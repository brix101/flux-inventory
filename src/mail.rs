use laravel::mail::Mailable;

#[derive(Mailable)]
#[mail(subject = "You're invited to {company_name} on Flux")]
pub struct CompanyInvitation {
    pub company_name: String,
    pub inviter_name: String,
    pub url: String,
}
